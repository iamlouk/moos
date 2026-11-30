-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: Some 1
Any/to Natural (Any/from Natural 1)
