-- RUN: %dhall --alpha-normalize %lang/tests/alpha-normalization/success/unit/FunctionBindingUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : Bool -> _}}
