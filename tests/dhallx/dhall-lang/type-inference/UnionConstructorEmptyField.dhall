-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionConstructorEmptyFieldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x \| y : Bool>}}
