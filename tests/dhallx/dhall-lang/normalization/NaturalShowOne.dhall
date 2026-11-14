-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalShowOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"1"}}
