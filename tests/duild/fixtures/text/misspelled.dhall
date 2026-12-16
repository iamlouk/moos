-- A generator that reads a config field: a misspelled field must be a located
-- error naming the field, not an empty generated file.
let cfg = { qemu = { binary = "qemu" } }

in  "qemu is ${cfg.qemu.binry}"
