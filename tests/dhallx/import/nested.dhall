-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 4
./data/nested.dhall
