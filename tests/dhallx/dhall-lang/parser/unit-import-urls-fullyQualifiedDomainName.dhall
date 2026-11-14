-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/urls/fullyQualifiedDomainName.dhall | FileCheck --match-full-lines %s

-- CHECK: {{https://example\.com\./someFile\.dhall}}
