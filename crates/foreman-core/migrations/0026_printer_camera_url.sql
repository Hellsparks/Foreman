-- A camera set by hand per printer (IP camera snapshot or MJPEG URL).
ALTER TABLE printer ADD COLUMN camera_url TEXT;
