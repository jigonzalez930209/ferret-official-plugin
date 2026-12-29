#!/usr/bin/env python3
"""Signs the samples of this folder again: python3 sign.py, or only that of Mexico: python3 sign.py cfdi

It needs `cryptography` and `xmllint`: the canonical text comes from libxml2, so that the
tests do not check the plugin against itself. The key is made here and thrown away.
"""
import base64, datetime, hashlib, pathlib, re, subprocess, sys
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa
from cryptography.x509.oid import NameOID

HERE = pathlib.Path(__file__).parent
DS = "http://www.w3.org/2000/09/xmldsig#"
C14N = "http://www.w3.org/TR/2001/REC-xml-c14n-20010315"
EXC = "http://www.w3.org/2001/10/xml-exc-c14n#"
SHA256 = "http://www.w3.org/2001/04/xmlenc#sha256"
b64 = lambda data: base64.b64encode(data).decode()

key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
name = x509.Name([
    x509.NameAttribute(NameOID.COMMON_NAME, "Talleres Núñez SL"),
    x509.NameAttribute(NameOID.SERIAL_NUMBER, "B12345674"),
])
cert = (x509.CertificateBuilder().subject_name(name).issuer_name(name).public_key(key.public_key())
    .serial_number(1).not_valid_before(datetime.datetime(2025, 1, 1)).not_valid_after(datetime.datetime(2030, 12, 31))
    .sign(key, hashes.SHA256()).public_bytes(serialization.Encoding.DER))

def canonical(xml, exclusive=False):
    # xmllint keeps the comments, and those of a whole document are not signed.
    xml = re.sub("<!--.*?-->", "", xml, flags=re.S)
    done = subprocess.run(["xmllint", "--exc-c14n" if exclusive else "--c14n", "-"],
        input=xml.encode(), check=True, capture_output=True)
    return done.stdout

def digest(data):
    return b64(hashlib.sha256(data).digest())

def sign(xml, spaces, transforms, exclusive=False, whole=True):
    """`xml` has {signature} where it goes; `spaces` are the namespaces in scope there."""
    scope = "" if exclusive else spaces
    # Alone, each part declares the namespaces that it inherits inside the invoice.
    part = lambda text, tag: canonical(text.replace(f"<{tag} ", f"<{tag} {scope} ", 1), exclusive)
    props = ('<xades:SignedProperties xmlns:ds="%s" xmlns:xades="http://uri.etsi.org/01903/v1.3.2#" Id="props">'
        '<xades:SignedSignatureProperties><xades:SigningTime>2026-03-02T10:00:00+01:00</xades:SigningTime>'
        '</xades:SignedSignatureProperties></xades:SignedProperties>') % DS
    how = EXC if exclusive else C14N
    inner = "".join(f"<ds:Transform Algorithm=\"{a}\">{body}</ds:Transform>" for a, body in transforms)
    info = (f'<ds:SignedInfo xmlns:ds="{DS}">\n<ds:CanonicalizationMethod Algorithm="{how}"/>'
        '<ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256"/>'
        + (f'<ds:Reference URI=""><ds:Transforms>{inner}</ds:Transforms><ds:DigestMethod Algorithm="{SHA256}"/>'
        f'<ds:DigestValue>{digest(canonical(xml.replace("{signature}", ""), exclusive))}</ds:DigestValue></ds:Reference>' if whole else "") +
        f'<ds:Reference URI="#props"><ds:DigestMethod Algorithm="{SHA256}"/>'
        f'<ds:DigestValue>{digest(part(props, "xades:SignedProperties"))}</ds:DigestValue></ds:Reference></ds:SignedInfo>')
    value = b64(key.sign(part(info, "ds:SignedInfo"), padding.PKCS1v15(), hashes.SHA256()))
    return xml.replace("{signature}",
        f'<ds:Signature xmlns:ds="{DS}" Id="sig">{info}<ds:SignatureValue>{value}</ds:SignatureValue>'
        f'<ds:KeyInfo><ds:X509Data><ds:X509Certificate>{b64(cert)}</ds:X509Certificate></ds:X509Data></ds:KeyInfo>'
        f'<ds:Object><xades:QualifyingProperties xmlns:xades="http://uri.etsi.org/01903/v1.3.2#" Target="#sig">{props}'
        '</xades:QualifyingProperties></ds:Object></ds:Signature>')

def cfdi():
    """Mexico: the seal signs a string with the data in the order of the SAT, written here by hand."""
    xml = ('<?xml version="1.0" encoding="UTF-8"?>\n<cfdi:Comprobante xmlns:cfdi="http://www.sat.gob.mx/cfd/4" '
        'xmlns:leyendasFisc="http://www.sat.gob.mx/leyendasFiscales" Total="116.00" Version="4.0" Serie="F" Folio="7" '
        'Fecha="2026-03-01T10:00:00" SubTotal="100.00" Moneda="MXN" TipoDeComprobante="I" Exportacion="01" '
        'LugarExpedicion="06000" NoCertificado="00001000000500000001" Certificado="{cert}" Sello="{seal}">\n'
        '  <cfdi:Emisor Rfc="AAA010101AAA" Nombre="Muebles   Kiwi" RegimenFiscal="601"/>\n'
        '  <cfdi:Receptor Rfc="XAXX010101000" Nombre="Público en general" DomicilioFiscalReceptor="06000" '
        'RegimenFiscalReceptor="616" UsoCFDI="S01"/>\n'
        '  <cfdi:Conceptos><cfdi:Concepto ClaveProdServ="56101504" Cantidad="1" ClaveUnidad="H87" Descripcion="Silla &amp; mesa" '
        'ValorUnitario="100.00" Importe="100.00" ObjetoImp="02"><cfdi:Impuestos><cfdi:Traslados><cfdi:Traslado Base="100.00" '
        'Impuesto="002" TipoFactor="Tasa" TasaOCuota="0.160000" Importe="16.00"/></cfdi:Traslados></cfdi:Impuestos></cfdi:Concepto></cfdi:Conceptos>\n'
        '  <cfdi:Impuestos TotalImpuestosTrasladados="16.00"><cfdi:Traslados><cfdi:Traslado Base="100.00" Impuesto="002" '
        'TipoFactor="Tasa" TasaOCuota="0.160000" Importe="16.00"/></cfdi:Traslados></cfdi:Impuestos>\n'
        '  <cfdi:Complemento><leyendasFisc:LeyendasFiscales version="1.0"><leyendasFisc:Leyenda norma="Art. 1" '
        'textoLeyenda="Calle Fierro 1"/></leyendasFisc:LeyendasFiscales></cfdi:Complemento>\n</cfdi:Comprobante>\n')
    text = ("||4.0|F|7|2026-03-01T10:00:00|00001000000500000001|100.00|MXN|116.00|I|01|06000|AAA010101AAA|Muebles Kiwi|601"
        "|XAXX010101000|Público en general|06000|616|S01|56101504|1|H87|Silla & mesa|100.00|100.00|02|100.00|002|Tasa|0.160000|16.00"
        "|100.00|002|Tasa|0.160000|16.00|16.00|1.0|Art. 1|Calle Fierro 1||")
    seal = b64(key.sign(text.encode(), padding.PKCS1v15(), hashes.SHA256()))
    (HERE / "signed-cfdi.xml").write_text(xml.replace("{cert}", b64(cert)).replace("{seal}", seal))

cfdi()
if "cfdi" in sys.argv:
    sys.exit()

ENVELOPED = (DS + "enveloped-signature", "")
# Spain: the usual one, with what a canonical form has to put in order.
bill = (HERE / "facturae.xml").read_text()
end = bill.rindex("</")
root = bill[end + 2:].strip().rstrip(">")
bill = bill[:end] + "<!-- kiwi --><Extensions z='1' a=\"&lt;&#9;2\"><![CDATA[a < b & c]]><?ferret kiwi?><Empty/></Extensions>{signature}" + bill[end:]
start = bill[bill.index("<" + root):]
declared = " ".join(w for w in start[:start.index(">")].split() if w.startswith("xmlns"))
(HERE / "signed-facturae.xsig").write_text(sign(bill, declared, [ENVELOPED]))
# A good signature, but only of its own date: it says nothing about the invoice.
(HERE / "signed-other.xsig").write_text(sign(bill, declared, [], whole=False))
# Italy: a style sheet before the invoice.
(HERE / "signed-fattura.xml").write_text(sign(
    '<?xml version="1.0" encoding="UTF-8"?>\n<?xml-stylesheet type="text/xsl" href="fatturapa.xsl"?>\n'
    '<p:FatturaElettronica xmlns:p="http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.2" versione="FPR12">'
    '<FatturaElettronicaHeader><CedentePrestatore><DatiAnagrafici><Anagrafica><Denominazione>Officina Kiwi</Denominazione>'
    '</Anagrafica></DatiAnagrafici></CedentePrestatore></FatturaElettronicaHeader><FatturaElettronicaBody><DatiGenerali>'
    '<DatiGeneraliDocumento><Divisa>EUR</Divisa><Data>2026-03-01</Data><Numero>7</Numero>'
    '<ImportoTotaleDocumento>122.00</ImportoTotaleDocumento></DatiGeneraliDocumento></DatiGenerali>'
    '</FatturaElettronicaBody>{signature}</p:FatturaElettronica>\n',
    'xmlns:p="http://ivaservizi.agenziaentrate.gov.it/docs/xsd/fatture/v1.2"', [ENVELOPED]))
# UBL: exclusive form, and an XPath that leaves the signature out.
xpath = '<ds:XPath>not(//ancestor-or-self::ds:Signature)</ds:XPath>'
(HERE / "signed-ubl.xml").write_text(sign(
    '<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2" '
    'xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2" '
    'xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2" '
    'xmlns:ext="urn:oasis:names:specification:ubl:schema:xsd:CommonExtensionComponents-2">'
    '<ext:UBLExtensions><ext:UBLExtension><ext:ExtensionContent>{signature}</ext:ExtensionContent></ext:UBLExtension></ext:UBLExtensions>'
    '<cbc:ID>U-1</cbc:ID><cbc:IssueDate>2026-03-01</cbc:IssueDate><cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>'
    '<cac:LegalMonetaryTotal><cbc:PayableAmount currencyID="EUR">242.00</cbc:PayableAmount></cac:LegalMonetaryTotal></Invoice>\n',
    "", [("http://www.w3.org/TR/1999/REC-xpath-19991116", xpath), (EXC, "")], exclusive=True))
