-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 256
0xFF + 1
