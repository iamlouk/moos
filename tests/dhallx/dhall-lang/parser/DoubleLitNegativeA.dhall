-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLitNegativeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{-1\.23}}
