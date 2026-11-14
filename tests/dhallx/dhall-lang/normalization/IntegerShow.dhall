-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer/show}}
