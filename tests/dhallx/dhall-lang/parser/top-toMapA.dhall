-- RUN: %dhall --parse %lang/tests/parser/success/toMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{toMap [{] foo = 1, bar = 4, baz = 9 [}]}}
