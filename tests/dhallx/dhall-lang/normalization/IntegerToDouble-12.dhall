-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerToDouble-12A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-12\.0}}
