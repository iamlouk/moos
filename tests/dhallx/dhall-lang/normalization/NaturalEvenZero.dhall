-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalEvenZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
