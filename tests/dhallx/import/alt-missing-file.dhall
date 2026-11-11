-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 0
./data/does-not-exist.dhall ? 0
