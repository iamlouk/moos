-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionProjectConstructorA.dhall | FileCheck %s

-- CHECK: {{<x : Bool>\.x}}
