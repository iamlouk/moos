-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionProjectConstructorA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{<x : Bool>\.x}}
