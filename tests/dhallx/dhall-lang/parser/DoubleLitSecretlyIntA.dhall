-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitSecretlyIntA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1\.0}}
