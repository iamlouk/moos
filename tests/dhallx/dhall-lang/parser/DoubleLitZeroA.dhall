-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{0\.0}}
