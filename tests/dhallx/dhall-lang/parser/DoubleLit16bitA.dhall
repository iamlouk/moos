-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLit16bitA.dhall | FileCheck %s

-- CHECK: {{5\.5}}
