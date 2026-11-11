-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitZeroA.dhall | FileCheck %s

-- CHECK: {{0\.0}}
