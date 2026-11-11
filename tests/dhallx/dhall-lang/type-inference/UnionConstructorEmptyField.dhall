-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionConstructorEmptyFieldA.dhall | FileCheck %s

-- CHECK: {{<x \| y : Bool>}}
