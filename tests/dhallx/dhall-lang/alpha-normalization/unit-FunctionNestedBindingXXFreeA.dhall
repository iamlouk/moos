-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionNestedBindingXXFreeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> \\_ : Bool -> \[_, _, _@1, x, x@1\]}}
