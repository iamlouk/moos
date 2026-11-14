-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalOddOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
