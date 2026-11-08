-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaA.dhall | FileCheck %s

-- CHECK: {{\\x : T -> x}}
