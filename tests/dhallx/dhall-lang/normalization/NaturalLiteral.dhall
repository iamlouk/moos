-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
