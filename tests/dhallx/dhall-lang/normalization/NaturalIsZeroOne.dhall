-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalIsZeroOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{False}}
