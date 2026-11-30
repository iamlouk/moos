-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: None Natural
Any/to Natural (Any/from Text "nope")
