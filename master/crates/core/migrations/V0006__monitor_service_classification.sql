ALTER TABLE services ADD COLUMN operator TEXT NOT NULL DEFAULT 'other' CHECK (operator IN ('ct', 'cu', 'cm', 'other'));
ALTER TABLE services ADD COLUMN ip_family TEXT NOT NULL DEFAULT 'ipv4' CHECK (ip_family IN ('ipv4', 'ipv6'));
ALTER TABLE probe_records ADD COLUMN packet_loss REAL CHECK (packet_loss BETWEEN 0 AND 100);
