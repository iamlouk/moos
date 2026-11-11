-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/FunctionTypeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{forall _ : Bool -> Natural}}
