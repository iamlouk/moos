-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/userinfoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://john:doe@example\.com/foo}}
