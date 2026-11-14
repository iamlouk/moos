-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> \\_ : Bool -> _ && _@1}}
