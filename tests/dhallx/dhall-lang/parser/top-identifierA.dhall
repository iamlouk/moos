-- RUN: %dhall --parse %lang/tests/parser/success/identifierA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\a : Type -> \\a : Type -> a@1}}
