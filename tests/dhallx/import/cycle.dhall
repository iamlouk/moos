-- RUN: not %dhall --normalize < %s 2>&1 | FileCheck %s
-- CHECK: import cycle detected
./data/cycleA.dhall
