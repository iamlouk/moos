-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNewTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Bool [}]}}
