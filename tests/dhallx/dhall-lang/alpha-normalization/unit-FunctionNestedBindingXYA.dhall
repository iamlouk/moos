-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXYA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> \\_ : Bool -> _@1 && _}}
