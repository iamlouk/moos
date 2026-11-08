-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaUnicodeA.dhall | FileCheck %s

-- CHECK: {{\\x : T -> y}}
