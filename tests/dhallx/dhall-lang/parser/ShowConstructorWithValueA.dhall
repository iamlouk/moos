-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShowConstructorWithValueA.dhall | FileCheck %s

-- CHECK: {{showConstructor <A : Bool>\.A False}}
