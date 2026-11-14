-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionTypeNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool -> Natural}}
