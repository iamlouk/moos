-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaNestedA.dhall | FileCheck %s

-- CHECK: {{\\x : T -> \\y : U -> x}}
