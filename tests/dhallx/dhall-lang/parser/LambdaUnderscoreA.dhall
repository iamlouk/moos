-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaUnderscoreA.dhall | FileCheck %s

-- CHECK: {{\\_ : T -> x}}
