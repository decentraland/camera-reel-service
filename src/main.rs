use camera_reel_service::places_client::PlacesClient;
use camera_reel_service::sns::SNSPublisher;
use camera_reel_service::s3_ops::{s3_credentials, CREDENTIALS_REQUEST_TIMEOUT};
use camera_reel_service::{database::Database, run, Context, Environment, Settings};
use clap::Parser;
use s3::{creds::Credentials, Bucket, Region};

const LOCAL_S3: &str = "http://localhost:4566";
#[derive(Parser, Debug)]
pub struct Arguments {
    #[clap(short, long, env, default_value = "3000")]
    port: u16,

    #[clap(long, env, default_value_t = String::from("http://localhost:3000"))]
    api_url: String,

    #[clap(long, short, env, default_value_t = String::from("postgres://postgres:postgres@localhost:5432/camera_reel"))]
    database_url: String,

    #[clap(long, env, default_value_t = String::from("us-east-1"))]
    aws_region: String,

    #[clap(long, short, env, default_value_t = String::from(LOCAL_S3))]
    s3_url: String,

    #[clap(long, env, default_value_t = String::from("camera-reel"))]
    s3_bucket_name: String,

    #[clap(long, env, default_value_t = 1000)]
    max_images_per_user: u64,

    #[clap(long, env, default_value_t = String::from("arn:aws:sns:us-east-1:000000000000:events"))]
    aws_sns_arn: String,

    #[clap(long, env)]
    aws_sns_endpoint: Option<String>,

    #[clap(long, env)]
    s3_access_key_id: Option<String>,

    #[clap(long, env)]
    s3_secret_access_key: Option<String>,

    #[clap(long, env, default_value_t = String::from("https://places.decentraland.org"))]
    places_api_url: String,

    #[clap(long, env, default_value_t = 300)]
    places_cache_ttl_seconds: u64,

    #[clap(long, env, default_value_t = 1000)]
    places_cache_max_size: u64,
}

#[actix_web::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = Arguments::parse();

    let database = Database::from_url(&args.database_url).await?;

    println!("Connected to the database");

    let aws_region = args.aws_region.clone();

    // Applies to every credential fetch, including the refresh on each request.
    s3::creds::set_request_timeout(Some(CREDENTIALS_REQUEST_TIMEOUT));

    let (region, credentials) = if args.s3_url == LOCAL_S3 {
        let region = Region::Custom {
            region: args.aws_region,
            endpoint: args.s3_url.to_owned(),
        };
        args.s3_url = format!("{}/{}", args.s3_url, args.s3_bucket_name);

        let credentials = Credentials::new(
            Some(args.s3_access_key_id.as_deref().unwrap_or("test")),
            Some(args.s3_secret_access_key.as_deref().unwrap_or("test")),
            None,
            None,
            None,
        )?;

        (region, credentials)
    } else {
        let region = args.aws_region.parse()?;
        let credentials = s3_credentials(
            args.s3_access_key_id.as_deref(),
            args.s3_secret_access_key.as_deref(),
        )?;

        (region, credentials)
    };

    let bucket = *Bucket::new(&args.s3_bucket_name, region, credentials)?.with_path_style();

    let s3_url = if !args.s3_url.ends_with('/') {
        args.s3_url.to_string()
    } else {
        let mut s3_url = args.s3_url.to_string();
        s3_url.remove(args.s3_url.len() - 1);
        s3_url
    };

    let settings = Settings {
        port: args.port,
        bucket_url: s3_url.to_string(),
        api_url: args.api_url,
        max_images_per_user: args.max_images_per_user,
        env: read_env(),
        aws_sns_arn: args.aws_sns_arn.clone(),
        aws_sns_endpoint: args.aws_sns_endpoint.clone(),
        places_api_url: args.places_api_url.clone(),
        places_cache_ttl_seconds: args.places_cache_ttl_seconds,
        places_cache_max_size: args.places_cache_max_size,
    };
    println!("Starting camera-reel-service");

    // Create SNS Publisher
    let sns_publisher =
        SNSPublisher::new(args.aws_sns_arn, args.aws_sns_endpoint, aws_region).await?;

    println!("SNS Publisher created");

    let places_client = PlacesClient::new(
        args.places_api_url,
        args.places_cache_ttl_seconds,
        args.places_cache_max_size,
    );

    let context = Context {
        settings,
        database,
        bucket,
        sns_publisher,
        places_client,
    };

    Ok(run(context).await.map_err(|e| {
        tracing::debug!("app finished with error: {:?}", e);
        e
    })?)
}

fn read_env() -> Environment {
    match std::env::var("ENV") {
        Ok(env) if env == "prd" => Environment::Prod,
        _ => Environment::Dev,
    }
}

#[cfg(test)]
mod tests {
    use super::Arguments;
    use clap::Parser;

    // One test, because it changes the process environment: separate tests could race on it.
    #[test]
    fn max_images_per_user_defaults_to_1000_and_can_be_overridden() {
        std::env::remove_var("MAX_IMAGES_PER_USER");
        let args = Arguments::try_parse_from(["camera-reel-service"]).unwrap();
        assert_eq!(args.max_images_per_user, 1000);

        let args = Arguments::try_parse_from(["camera-reel-service", "--max-images-per-user", "7"])
            .unwrap();
        assert_eq!(args.max_images_per_user, 7);

        std::env::set_var("MAX_IMAGES_PER_USER", "9");
        let args = Arguments::try_parse_from(["camera-reel-service"]);
        std::env::remove_var("MAX_IMAGES_PER_USER");
        assert_eq!(args.unwrap().max_images_per_user, 9);
    }
}
