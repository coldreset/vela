# Xiaomi 11 Pro. Read-only verified on hardware 2026-12-10.
device = mars
model = Xiaomi 11 Pro
slots = a/b
super = yes
fstab = /vendor/etc/fstab.qcom, /vendor/etc/fstab.default
metadata_encryption = aes-256-xts:wrappedkey_v0
file_encryption = aes-256-xts:aes-256-cts:v2
key_service = keymaster
never_write = boot, vbmeta, vbmeta_system, persist, modem, super
support = read
