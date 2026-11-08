-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitInfinityA.dhall | FileCheck %s

-- CHECK: {{Infinity}}
