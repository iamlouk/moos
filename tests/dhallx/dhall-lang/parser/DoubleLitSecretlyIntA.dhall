-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitSecretlyIntA.dhall | FileCheck %s

-- CHECK: {{1\.0}}
