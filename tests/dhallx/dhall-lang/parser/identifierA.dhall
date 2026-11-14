-- RUN: %dhall --parse %lang/tests/parser/success/identifierA.dhall | FileCheck %s

-- CHECK: {{\\a : Type -> \\a : Type -> a@1}}
