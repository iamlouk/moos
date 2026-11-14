-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionApplicationNormalizeArgumentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool -> Natural}}
