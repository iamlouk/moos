-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : [{] p : Bool, q : Text [}], b : Double [}]}}
