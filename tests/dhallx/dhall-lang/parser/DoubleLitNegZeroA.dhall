-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegZeroA.dhall | FileCheck %s

-- CHECK: {{-0\.0}}
