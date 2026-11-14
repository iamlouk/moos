-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractGreaterA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{7}}
