-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalOddA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/odd}}
