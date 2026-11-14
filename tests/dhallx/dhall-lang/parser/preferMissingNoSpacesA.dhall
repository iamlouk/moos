-- RUN: %dhall --parse %lang/tests/parser/success/preferMissingNoSpacesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{missing // foo}}
