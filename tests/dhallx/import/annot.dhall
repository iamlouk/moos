-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 3
./data/simple.dhall : Natural
