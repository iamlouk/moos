-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/pathTerminationLambdaA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : \./example -> x}}
