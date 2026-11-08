-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNewTypeA.dhall | FileCheck %s

-- CHECK: {{[{] a : Bool [}]}}
