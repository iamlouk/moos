-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegInfinityA.dhall | FileCheck %s

-- CHECK: {{-Infinity}}
