-- RUN: %dhall --parse %lang/tests/parser/success/unit/LambdaUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\_ : T -> x}}
