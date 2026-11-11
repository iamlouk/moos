-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionTypeA.dhall | FileCheck %s

-- CHECK: {{<x : Bool \| z>}}
