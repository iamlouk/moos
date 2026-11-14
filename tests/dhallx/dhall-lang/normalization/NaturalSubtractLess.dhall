-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractLessA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{0}}
