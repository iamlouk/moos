-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-1}}
