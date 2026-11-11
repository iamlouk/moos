-- Superset extension: 0x... hex natural literals (distinct from 0x"..." bytes)
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 268435456
0x10000000
