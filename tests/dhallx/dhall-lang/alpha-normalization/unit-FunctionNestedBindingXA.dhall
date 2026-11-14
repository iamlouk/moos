-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> \\_ : Natural -> _@1}}
