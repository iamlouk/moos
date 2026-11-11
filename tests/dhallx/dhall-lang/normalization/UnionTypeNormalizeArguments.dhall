-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionTypeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{<x : Bool \| z>}}
