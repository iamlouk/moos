-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaNestedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : T -> \\y : U -> x}}
