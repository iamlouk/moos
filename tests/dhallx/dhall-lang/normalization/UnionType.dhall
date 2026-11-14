-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : Bool \| z>}}
