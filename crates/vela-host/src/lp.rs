//! Read-only liblp view: which logical partition lives where inside `super`.
//!
//! The text comes from Android's `lpdump`; keeping the parser here means the
//! same offsets are used by the CLI, the planner and, later, the writer.

/// One linear extent. All numbers are 512-byte sectors, as liblp reports them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extent {
    pub logical_start: u64,
    pub logical_end: u64,
    pub physical_start: u64,
    pub target: String,
}

impl Extent {
    pub fn len_bytes(&self) -> u64 {
        self.logical_end
            .saturating_sub(self.logical_start)
            .saturating_add(1)
            .saturating_mul(512)
    }

    pub fn logical_offset(&self) -> u64 {
        self.logical_start.saturating_mul(512)
    }

    pub fn physical_offset(&self) -> u64 {
        self.physical_start.saturating_mul(512)
    }
}

/// A logical partition and its extents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalPartition {
    pub name: String,
    pub group: Option<String>,
    pub attributes: Option<String>,
    pub extents: Vec<Extent>,
}

impl LogicalPartition {
    pub fn is_mapped(&self) -> bool {
        !self.extents.is_empty()
    }

    /// The maximum logical byte the partition reaches.
    pub fn size_bytes(&self) -> u64 {
        self.extents
            .iter()
            .map(|e| (e.logical_end + 1).saturating_mul(512))
            .max()
            .unwrap_or(0)
    }

    pub fn first_physical_offset(&self) -> Option<u64> {
        self.extents.iter().map(Extent::physical_offset).min()
    }

    /// Logical writes are split by extent; each segment knows both offsets.
    pub fn segments(&self) -> Vec<Segment> {
        let mut out: Vec<Segment> = self
            .extents
            .iter()
            .map(|e| Segment {
                logical_offset: e.logical_offset(),
                physical_offset: e.physical_offset(),
                len: e.len_bytes(),
            })
            .collect();
        out.sort_by_key(|s| s.logical_offset);
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Offset inside the logical partition.
    pub logical_offset: u64,
    /// Offset inside the `super` block device.
    pub physical_offset: u64,
    pub len: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuperLayout {
    pub version: Option<String>,
    pub flags: Option<String>,
    pub super_size: u64,
    pub partitions: Vec<LogicalPartition>,
}

impl SuperLayout {
    pub fn virtual_ab(&self) -> bool {
        self.flags
            .as_deref()
            .map(|f| f.contains("virtual_ab"))
            .unwrap_or(false)
    }

    pub fn partition(&self, name: &str) -> Option<&LogicalPartition> {
        self.partitions.iter().find(|p| p.name == name)
    }

    pub fn mapped(&self) -> impl Iterator<Item = &LogicalPartition> {
        self.partitions.iter().filter(|p| p.is_mapped())
    }

    pub fn unmapped(&self) -> impl Iterator<Item = &LogicalPartition> {
        self.partitions.iter().filter(|p| !p.is_mapped())
    }

    /// Whether any logical partition belongs to the inactive slot.
    ///
    /// On classic A/B the inactive slot's partitions live in `super` too, so
    /// their absence is what a virtual A/B layout looks like: the inactive slot
    /// is a COW snapshot in `/data` and `super` only holds the running slot.
    pub fn has_inactive_slot(&self) -> bool {
        self.partitions
            .iter()
            .any(|p| p.is_mapped() && p.name.ends_with("_b"))
    }

    /// Highest byte any extent reaches inside `super`. The gap between this
    /// and the `super` partition size is the free budget.
    pub fn used_bytes(&self) -> u64 {
        self.partitions
            .iter()
            .flat_map(|p| p.extents.iter())
            .map(|e| {
                e.physical_start
                    .saturating_add(e.logical_end.saturating_sub(e.logical_start))
                    .saturating_add(1)
                    .saturating_mul(512)
            })
            .max()
            .unwrap_or(0)
    }
}

/// Parse `lpdump` text. Unknown lines are ignored on purpose: the tool grows.
pub fn parse_lpdump(text: &str) -> SuperLayout {
    let mut layout = SuperLayout::default();
    let mut current: Option<LogicalPartition> = None;
    let mut in_partitions = false;
    let mut in_block = false;

    for line in text.lines() {
        let line = line.trim();
        if line == "Partition table:" {
            in_partitions = true;
            in_block = false;
            continue;
        }
        if line == "Block device table:" {
            in_block = true;
            in_partitions = false;
            if let Some(p) = current.take() {
                layout.partitions.push(p);
            }
            continue;
        }
        if line == "Super partition layout:" || line == "Group table:" {
            in_partitions = false;
            in_block = false;
            if let Some(p) = current.take() {
                layout.partitions.push(p);
            }
            continue;
        }
        if line.starts_with("Metadata version:") {
            layout.version = line.split_once(':').map(|(_, v)| v.trim().to_string());
            continue;
        }
        if line.starts_with("Header flags:") {
            layout.flags = line.split_once(':').map(|(_, v)| v.trim().to_string());
            continue;
        }
        if in_block && line.starts_with("Size:") {
            if let Some(v) = line.split(':').nth(1) {
                if let Some(n) = v.split_whitespace().next().and_then(|n| n.parse().ok()) {
                    layout.super_size = n;
                }
            }
            continue;
        }
        if !in_partitions {
            continue;
        }
        if let Some(name) = line.strip_prefix("Name:") {
            if let Some(p) = current.take() {
                layout.partitions.push(p);
            }
            current = Some(LogicalPartition {
                name: name.trim().to_string(),
                group: None,
                attributes: None,
                extents: Vec::new(),
            });
        } else if let Some(group) = line.strip_prefix("Group:") {
            if let Some(p) = current.as_mut() {
                p.group = Some(group.trim().to_string());
            }
        } else if let Some(attr) = line.strip_prefix("Attributes:") {
            if let Some(p) = current.as_mut() {
                p.attributes = Some(attr.trim().to_string());
            }
        } else if let Some(p) = current.as_mut() {
            // "0 .. 35031 linear super 2048"
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() >= 6 && fields[1] == ".." {
                let (Ok(logical_start), Ok(logical_end), Ok(physical_start)) = (
                    fields[0].parse::<u64>(),
                    fields[2].parse::<u64>(),
                    fields[5].parse::<u64>(),
                ) else {
                    continue;
                };
                p.extents.push(Extent {
                    logical_start,
                    logical_end,
                    physical_start,
                    target: fields[4].to_string(),
                });
            }
        }
    }
    if let Some(p) = current.take() {
        layout.partitions.push(p);
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARS: &str = include_str!("../../../fixtures/mars-lpdump.txt");

    #[test]
    fn parses_the_mars_layout() {
        let layout = parse_lpdump(MARS);
        assert_eq!(layout.version.as_deref(), Some("10.2"));
        assert!(layout.virtual_ab());
        assert_eq!(layout.super_size, 9_126_805_504);
        assert_eq!(layout.partitions.len(), 12);
        // 8.5 GiB super minus the measured 1.98 GiB free
        assert_eq!(layout.used_bytes(), 7_004_516_352);

        let system_a = layout.partition("system_a").unwrap();
        assert!(system_a.is_mapped());
        assert_eq!(system_a.size_bytes(), 794_214_400);
        assert_eq!(system_a.first_physical_offset(), Some(7_993_344 * 512));
        assert_eq!(system_a.segments().len(), 1);

        // VABC: slot b metadata exists but has no extents
        let system_b = layout.partition("system_b").unwrap();
        assert!(!system_b.is_mapped());
        assert_eq!(system_b.size_bytes(), 0);
        assert_eq!(layout.mapped().count(), 6);
    }

    #[test]
    fn a_layout_without_slot_b_is_a_snapshot_layout() {
        let layout = parse_lpdump(MARS);
        // the flags already say so, but the extents say it a second time: a
        // classic A/B device would have slot b mapped inside super as well
        assert!(layout.virtual_ab());
        assert!(!layout.has_inactive_slot());
    }

    #[test]
    fn a_segment_lands_at_the_physical_offset_in_an_image() {
        use vela_io::{BlockDevice, FileDisk};

        let text = "\
Partition table:
------------------------
  Name: demo
  Extents:
    0 .. 7 linear super 16
------------------------
";
        let layout = parse_lpdump(text);
        let segment = layout.partition("demo").unwrap().segments()[0].clone();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!(
            "lp-segment-{}-{}.img",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::File::create(&path)
            .unwrap()
            .set_len(64 * 1024)
            .unwrap();
        let mut disk = FileDisk::open(&path).unwrap();
        disk.write_at(segment.physical_offset, b"VELA-LOGICAL")
            .unwrap();
        disk.sync().unwrap();
        let mut back = [0u8; 12];
        disk.read_at(segment.physical_offset, &mut back).unwrap();
        assert_eq!(&back, b"VELA-LOGICAL");
        drop(disk);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn splits_a_partition_across_extents() {
        let text = "\
Partition table:
------------------------
  Name: split
  Extents:
    0 .. 7 linear super 16
    8 .. 15 linear super 100
------------------------
";
        let layout = parse_lpdump(text);
        let p = layout.partition("split").unwrap();
        assert_eq!(p.size_bytes(), 16 * 512);
        let segments = p.segments();
        assert_eq!(segments.len(), 2);
        assert_eq!(
            segments[0],
            Segment {
                logical_offset: 0,
                physical_offset: 16 * 512,
                len: 8 * 512
            }
        );
        assert_eq!(segments[1].logical_offset, 8 * 512);
        assert_eq!(segments[1].physical_offset, 100 * 512);
    }
}
