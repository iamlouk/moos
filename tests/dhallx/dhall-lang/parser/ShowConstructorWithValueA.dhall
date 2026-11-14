-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShowConstructorWithValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{showConstructor \(<A : Bool>\.A False\)}}
