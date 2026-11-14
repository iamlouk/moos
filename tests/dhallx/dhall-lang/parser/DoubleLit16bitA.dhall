-- RUN: %dhall --parse %lang/tests/parser/success/unit/DoubleLit16bitA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{5\.5}}
