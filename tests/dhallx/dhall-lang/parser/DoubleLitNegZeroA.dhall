-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-0\.0}}
