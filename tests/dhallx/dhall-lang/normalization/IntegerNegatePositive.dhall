-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegatePositiveA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-3}}
