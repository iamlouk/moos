-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalEvenA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/even}}
