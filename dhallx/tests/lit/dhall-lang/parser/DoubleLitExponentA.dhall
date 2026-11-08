-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitExponentA.dhall | FileCheck %s

-- CHECK: {{12300\.0}}
