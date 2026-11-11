-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitPositiveA.dhall | FileCheck %s

-- CHECK: {{1\.23}}
