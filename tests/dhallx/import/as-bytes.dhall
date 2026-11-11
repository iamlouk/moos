-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: [0x"01", 0x"02", 0x"ff"]
./data/example.bin as Bytes
