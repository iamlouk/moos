-- RUN: %dhall --parse %lang/tests/parser/success/preferMissingNoSpacesA.dhall | FileCheck %s

-- CHECK: {{missing // foo}}
