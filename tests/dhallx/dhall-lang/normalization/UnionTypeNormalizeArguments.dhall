-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionTypeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : Bool \| z>}}
