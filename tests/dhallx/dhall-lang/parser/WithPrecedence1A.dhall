-- RUN: %dhall --parse %lang/tests/parser/success/unit/WithPrecedence1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = Some 1 [}] with a = Some 2 with a = Some 3}}
