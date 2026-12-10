# Xiaomi 11 Pro（mars）· 这份文件用 `vela plan -d …` 的同一套解析器读，
# 写了未知键会直接报 `unknown key`，不会悄悄忽略。
# 完整机型数据（含每个分区的大小）在 fixtures/mars.toml，这份只留换机型时要动的那几项。
# 读数来源与日期见 fixtures/mars.toml 顶部注释。

codename      = mars
model         = Xiaomi Mi 11 Pro
soc           = SM8350
firmware      = V14.0.13.0.TKACNXM

ab            = true
virtual_ab    = true
slots         = 2
avb           = false
fbe           = true
vbmeta_flags  = 0x3

super_free    = 2122289152
data_free     = 207G
never_write   = boot, vbmeta, vbmeta_system, persist, modem, super

active_slot   = 0
boot_count    = 0
max_boot_count = 5

[partition boot_a]
size = 192M

[partition boot_b]
size = 192M

[partition dtbo_a]
size = 24M

[partition dtbo_b]
size = 24M

[partition metadata]
size = 16M

[partition super]
size = 8704M

[partition userdata]
size = 227400M
