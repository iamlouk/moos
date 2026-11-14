-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : T -> x}}
