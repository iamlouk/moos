-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusOneAndOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2}}
