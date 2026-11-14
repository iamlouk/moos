-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegInfinityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-Infinity}}
