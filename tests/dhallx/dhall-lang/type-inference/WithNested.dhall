-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNestedA.dhall | FileCheck %s

-- CHECK: {{[{] a : [{] p : Bool, q : Text [}], b : Double [}]}}
