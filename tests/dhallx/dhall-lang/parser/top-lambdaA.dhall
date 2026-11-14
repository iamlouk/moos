-- RUN: %dhall --parse %lang/tests/parser/success/lambdaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\a : Type -> \\b : Type -> a}}
