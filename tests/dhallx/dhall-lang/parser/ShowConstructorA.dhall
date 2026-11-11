-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShowConstructorA.dhall | FileCheck %s

-- CHECK: {{showConstructor <A>\.A}}
