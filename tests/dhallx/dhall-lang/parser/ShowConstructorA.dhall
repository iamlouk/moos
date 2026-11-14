-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShowConstructorA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{showConstructor <A>\.A}}
