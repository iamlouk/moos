-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegativeA.dhall | FileCheck %s

-- CHECK: {{-1\.23}}
