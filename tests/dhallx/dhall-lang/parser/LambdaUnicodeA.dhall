-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : T -> y}}
