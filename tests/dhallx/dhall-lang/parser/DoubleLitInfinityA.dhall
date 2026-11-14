-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitInfinityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\+Infinity}}
