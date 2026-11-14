-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractZero1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/subtract 0}}
